use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use parquet::column::reader::{ColumnReader, ColumnReaderImpl};
use parquet::data_type::DataType;
use parquet::file::reader::{FileReader, SerializedFileReader};
use tapetiles_core::manifest::{DataFile, Manifest};
use tapetiles_pack::{
    ColumnMap, Error, PackOptions, ParquetSource, Report, SideWords, SourceDetails, TradeSource,
    pack,
};
use tempfile::TempDir;

pub const YEAR_2024: i64 = 1_704_067_200;
/// The same moment in microseconds, as stored.
pub const START: i128 = YEAR_2024 as i128 * 1_000_000;

pub fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures/synthetic")
}

pub fn manifest_of(root: &Path) -> Manifest {
    let json = fs::read(root.join("manifest.json")).unwrap();
    let manifest: Manifest = serde_json::from_slice(&json).unwrap();
    manifest.validate().unwrap();
    manifest
}

/// The fixture's own trade files, read as an ordinary Parquet input.
pub fn fixture_source() -> ParquetSource {
    let root = fixture();
    let files = manifest_of(&root).trades.files;
    ParquetSource::new(
        files.iter().map(|file| root.join(&file.path)).collect(),
        ColumnMap {
            time: "ts".into(),
            side: Some("side".into()),
            id: Some("id".into()),
            side_words: SideWords {
                buy: vec!["1".into()],
                sell: vec!["2".into()],
                unknown: vec!["0".into()],
            },
            ..ColumnMap::default()
        },
    )
}

pub fn fixture_options() -> PackOptions {
    let expected = manifest_of(&fixture());
    PackOptions {
        symbol: expected.symbol,
        base: expected.base,
        quote: expected.quote,
        bin_size: Some("0.5".into()),
        gaps: expected.gaps,
        source: SourceDetails {
            name: Some(expected.source.name),
            synthetic: expected.source.synthetic,
            licence: expected.source.licence,
            ..SourceDetails::default()
        },
        ..PackOptions::default()
    }
}

/// The fixture's trades packed again, once for all tests that only look at the result.
pub fn packed_fixture() -> &'static Packed {
    static PACKED: LazyLock<Packed> = LazyLock::new(|| {
        // Statics are never dropped, so a temporary folder would be left behind.
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("packed-fixture");
        if root.exists() {
            fs::remove_dir_all(&root).unwrap();
        }
        let report = pack(&fixture_source(), &fixture_options(), &root, &mut |_| {}).unwrap();
        Packed {
            _folder: None,
            root,
            report,
        }
    });
    &PACKED
}

/// Default column names, with a side and an id.
pub fn full_columns() -> ColumnMap {
    ColumnMap {
        side: Some("side".into()),
        id: Some("id".into()),
        ..ColumnMap::default()
    }
}

pub fn options() -> PackOptions {
    PackOptions {
        symbol: "TEST-USD".into(),
        ..PackOptions::default()
    }
}

/// Packs into a fresh temporary folder.
pub fn pack_new(source: &dyn TradeSource, options: &PackOptions) -> Result<Packed, Error> {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("out");
    let report = pack(source, options, &root, &mut |_| {})?;
    assert_eq!(manifest_of(&root), report.manifest);
    Ok(Packed {
        _folder: Some(folder),
        root,
        report,
    })
}

pub struct Packed {
    /// Deletes the dataset when dropped.
    _folder: Option<TempDir>,
    pub root: PathBuf,
    pub report: Report,
}

impl Packed {
    pub fn trades(&self) -> Vec<Vec<i128>> {
        read_all(&self.root, &self.report.manifest.trades.files)
    }
}

/// Every table of a dataset with its files.
pub fn tables(manifest: &Manifest) -> Vec<(String, &[DataFile])> {
    let mut tables = vec![("trades".to_owned(), manifest.trades.files.as_slice())];
    tables.extend(
        manifest
            .levels
            .iter()
            .map(|level| (level.name.clone(), level.files.as_slice())),
    );
    tables.extend(
        manifest
            .bins
            .iter()
            .map(|bins| ("bins".to_owned(), bins.files.as_slice())),
    );
    tables
}

pub fn open(path: &Path) -> SerializedFileReader<File> {
    SerializedFileReader::new(File::open(path).unwrap()).unwrap()
}

/// Reads the files of one table into rows of plain integers.
pub fn read_all(root: &Path, files: &[DataFile]) -> Vec<Vec<i128>> {
    let mut rows = Vec::new();
    for file in files {
        let reader = open(&root.join(&file.path));
        for index in 0..reader.num_row_groups() {
            let group = reader.get_row_group(index).unwrap();
            let count = usize::try_from(group.metadata().num_rows()).unwrap();
            let columns: Vec<Vec<i128>> = (0..group.num_columns())
                .map(|column| integers(group.get_column_reader(column).unwrap(), count))
                .collect();
            rows.extend((0..count).map(|row| columns.iter().map(|column| column[row]).collect()));
        }
    }
    rows
}

fn integers(reader: ColumnReader, count: usize) -> Vec<i128> {
    fn read<T: DataType>(mut reader: ColumnReaderImpl<T>, count: usize) -> Vec<T::T> {
        let mut values = Vec::new();
        reader.read_records(count, None, None, &mut values).unwrap();
        assert_eq!(values.len(), count);
        values
    }
    match reader {
        ColumnReader::Int32ColumnReader(reader) => {
            read(reader, count).into_iter().map(i128::from).collect()
        }
        ColumnReader::Int64ColumnReader(reader) => {
            read(reader, count).into_iter().map(i128::from).collect()
        }
        ColumnReader::FixedLenByteArrayColumnReader(reader) => read(reader, count)
            .iter()
            .map(|value| i128::from_be_bytes(value.data().try_into().unwrap()))
            .collect(),
        _ => panic!("a dataset has no other column types"),
    }
}

/// Every file below `root` with its contents.
pub fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                files.insert(
                    path.strip_prefix(root).unwrap().to_owned(),
                    fs::read(&path).unwrap(),
                );
            }
        }
    }
    files
}

/// Input files that live as long as the test.
pub struct Inputs(TempDir);

impl Inputs {
    pub fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    pub fn file(&self, name: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path(name);
        fs::write(&path, contents).unwrap();
        path
    }

    pub fn zip(&self, name: &str, entries: &[(&str, &str)]) -> PathBuf {
        let path = self.path(name);
        let mut archive = zip::ZipWriter::new(File::create(&path).unwrap());
        for (entry, contents) in entries {
            archive
                .start_file(*entry, zip::write::SimpleFileOptions::default())
                .unwrap();
            archive.write_all(contents.as_bytes()).unwrap();
        }
        archive.finish().unwrap();
        path
    }
}

/// Asserts that packing fails on `row` for a reason containing `reason`.
#[track_caller]
pub fn assert_row_error(result: Result<Packed, Error>, file: &str, row: u64, reason: &str) {
    match result.err() {
        Some(Error::Row {
            file: found,
            row: at,
            reason: why,
        }) => {
            assert!(found.ends_with(file), "file is {found}");
            assert_eq!(at, row, "{why}");
            assert!(why.contains(reason), "reason is {why}");
        }
        other => panic!("expected an error on row {row}, got {other:?}"),
    }
}

/// Asserts that packing fails with a message containing `text`.
#[track_caller]
pub fn assert_error(result: Result<Packed, Error>, text: &str) {
    let message = result.err().expect("packing should fail").to_string();
    assert!(message.contains(text), "message is {message}");
}
