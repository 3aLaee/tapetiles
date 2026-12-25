//! The Parquet files must have exactly the shape a browser reader relies on.

use parquet::basic::{Compression, Encoding};
use parquet::column::page::Page;
use parquet::file::metadata::ColumnChunkMetaData;
use parquet::file::reader::FileReader;
use parquet::file::statistics::Statistics;
use sha2::{Digest, Sha256};
use tapetiles_core::layout::{BAR_ROWS_PER_GROUP, BIN_ROWS_PER_GROUP, TRADE_ROWS_PER_GROUP};
use tapetiles_core::manifest::DataFile;
use tapetiles_pack::{ColumnMap, CsvSource};

use crate::support::*;

fn each_file(packed: &Packed, mut check: impl FnMut(&str, &DataFile)) {
    let tables = tables(&packed.report.manifest);
    assert_eq!(tables.len(), 9);
    for (table, files) in tables {
        files.iter().for_each(|file| check(&table, file));
    }
}

#[test]
fn names_sizes_and_footers_match_the_bytes_on_disk() {
    let packed = packed_fixture();
    each_file(packed, |_, file| {
        let bytes = std::fs::read(packed.root.join(&file.path)).unwrap();
        let hash: String = Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(file.sha256, hash);
        assert!(file.path.ends_with(&format!("-{}.parquet", &hash[..16])));
        assert_eq!(file.bytes, bytes.len() as u64);
        let (rest, magic) = bytes.split_last_chunk::<4>().unwrap();
        assert_eq!(magic, b"PAR1");
        let (_, footer) = rest.split_last_chunk::<4>().unwrap();
        assert_eq!(
            file.footer_bytes,
            u64::from(u32::from_le_bytes(*footer)) + 8
        );
    });
}

#[test]
fn row_groups_are_full_except_the_last() {
    let packed = packed_fixture();
    let mut several = 0;
    each_file(packed, |table, file| {
        let full = match table {
            "trades" => TRADE_ROWS_PER_GROUP,
            "bins" => BIN_ROWS_PER_GROUP,
            _ => BAR_ROWS_PER_GROUP,
        };
        let reader = open(&packed.root.join(&file.path));
        let sizes: Vec<usize> = reader
            .metadata()
            .row_groups()
            .iter()
            .map(|group| usize::try_from(group.num_rows()).unwrap())
            .collect();
        let (last, others) = sizes.split_last().unwrap();
        assert!(
            others.iter().all(|&size| size == full) && (1..=full).contains(last),
            "{sizes:?}"
        );
        assert_eq!(sizes.iter().sum::<usize>() as u64, file.rows);
        several += usize::from(sizes.len() > 1);
    });
    assert!(several >= 3, "the fixture should fill several row groups");
}

#[test]
fn every_column_chunk_follows_the_layout() {
    let packed = packed_fixture();
    each_file(packed, |_, file| {
        let reader = open(&packed.root.join(&file.path));
        let metadata = reader.metadata();
        assert_eq!(
            metadata.file_metadata().created_by(),
            Some("tapetiles layout version 1")
        );
        assert!(metadata.file_metadata().key_value_metadata().is_none());
        for index in 0..reader.num_row_groups() {
            let group = reader.get_row_group(index).unwrap();
            for (column, chunk) in group.metadata().columns().iter().enumerate() {
                let name = chunk.column_path().string();
                let encodings: Vec<Encoding> = chunk.encodings().collect();
                assert_eq!(chunk.compression(), Compression::SNAPPY, "{name}");
                assert!(chunk.column_index_offset().is_none(), "{name}");
                assert!(chunk.offset_index_offset().is_none(), "{name}");
                assert!(chunk.bloom_filter_offset().is_none(), "{name}");
                assert_statistics(&name, chunk);

                let pages = group.get_column_page_reader(column).unwrap();
                let (mut data, mut dictionary) = (Vec::new(), 0);
                for page in pages {
                    match page.unwrap() {
                        Page::DictionaryPage { .. } => dictionary += 1,
                        page => data.push(page.encoding()),
                    }
                }
                let expected = match name.as_str() {
                    "side" => Encoding::RLE_DICTIONARY,
                    "notional" => Encoding::BYTE_STREAM_SPLIT,
                    _ => Encoding::DELTA_BINARY_PACKED,
                };
                assert_eq!(data, [expected], "pages of {name}");
                assert_eq!(dictionary, usize::from(name == "side"), "{name}");
                assert!(encodings.contains(&expected), "{name}: {encodings:?}");
            }
        }
    });
}

fn assert_statistics(name: &str, chunk: &ColumnChunkMetaData) {
    if name != "ts" {
        assert!(chunk.statistics().is_none(), "{name} has statistics");
        return;
    }
    let Some(Statistics::Int64(statistics)) = chunk.statistics() else {
        panic!("ts has no statistics");
    };
    assert!(statistics.min_is_exact() && statistics.max_is_exact());
    assert!(statistics.min_opt() <= statistics.max_opt() && statistics.min_opt().is_some());
}

#[test]
fn time_statistics_are_the_first_and_last_row_of_each_group() {
    let packed = packed_fixture();
    each_file(packed, |_, file| {
        let rows = read_all(&packed.root, std::slice::from_ref(file));
        let reader = open(&packed.root.join(&file.path));
        let mut start = 0;
        for group in reader.metadata().row_groups() {
            let end = start + usize::try_from(group.num_rows()).unwrap();
            let Some(Statistics::Int64(statistics)) = group.column(0).statistics() else {
                panic!("ts has no statistics");
            };
            assert_eq!(
                statistics.min_opt().copied().map(i128::from),
                Some(rows[start][0])
            );
            assert_eq!(
                statistics.max_opt().copied().map(i128::from),
                Some(rows[end - 1][0])
            );
            start = end;
        }
        assert_eq!(
            (i128::from(file.first), i128::from(file.last)),
            (rows[0][0], rows[start - 1][0])
        );
    });
}

/// Names, order, physical types, annotations and nullability all come from the reference.
#[test]
fn schemas_equal_the_reference() {
    let packed = packed_fixture();
    let expected = manifest_of(&fixture());
    for ((name, files), (_, expected_files)) in tables(&packed.report.manifest)
        .iter()
        .zip(tables(&expected))
    {
        let columns = |path| {
            let reader = open(path);
            let schema = reader.metadata().file_metadata().schema_descr();
            schema
                .columns()
                .iter()
                .map(|column| column.self_type_ptr())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            columns(&packed.root.join(&files[0].path)),
            columns(&fixture().join(&expected_files[0].path)),
            "{name}"
        );
    }
}

#[test]
fn the_id_column_is_absent_without_ids() {
    let inputs = Inputs::new();
    let file = inputs.file(
        "t.csv",
        "time,price,qty\n1704067200,1.5,2\n1704067201,1.25,3\n",
    );
    let packed = pack_new(
        &CsvSource::new(vec![file], ColumnMap::default()),
        &options(),
    )
    .unwrap();
    let trades = &packed.report.manifest.trades;
    assert!(!trades.has_ids);
    assert_eq!(
        packed.trades(),
        [
            [i128::from(YEAR_2024) * 1_000_000, 150, 2, 0],
            [i128::from(YEAR_2024 + 1) * 1_000_000, 125, 3, 0],
        ]
    );
}
