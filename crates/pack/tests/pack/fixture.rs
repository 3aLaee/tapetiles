//! The fixture was written by an independent implementation of the layout.
//! Packing its trades again must give the same dataset.

use std::fmt::Write;

use tapetiles_core::decimal;
use tapetiles_pack::{ColumnMap, CsvSource, SideWords, TimeUnit};

use crate::support::*;

#[test]
fn every_row_equals_the_reference() {
    let expected = manifest_of(&fixture());
    let packed = packed_fixture();
    let actual = &packed.report.manifest;

    let tables = tables(actual);
    let expected_tables = crate::support::tables(&expected);
    assert_eq!(tables.len(), expected_tables.len());
    for ((name, files), (expected_name, expected_files)) in tables.iter().zip(&expected_tables) {
        assert_eq!(name, expected_name);
        let shape = |files: &[tapetiles_core::manifest::DataFile]| -> Vec<_> {
            files
                .iter()
                .map(|file| {
                    let (partition_and_part, _hash) = file.path.rsplit_once('-').unwrap();
                    (
                        partition_and_part.to_owned(),
                        file.rows,
                        file.first,
                        file.last,
                    )
                })
                .collect()
        };
        assert_eq!(shape(files), shape(expected_files), "files of {name}");
        // Not assert_eq: a failure would print a hundred thousand rows.
        let rows = read_all(&packed.root, files);
        let expected_rows = read_all(&fixture(), expected_files);
        let different = rows.iter().zip(&expected_rows).position(|(a, b)| a != b);
        assert_eq!(different, None, "first different row of {name}");
        assert_eq!(rows.len(), expected_rows.len(), "rows of {name}");
    }
}

#[test]
fn the_manifest_describes_the_same_dataset() {
    let mut expected = manifest_of(&fixture());
    let packed = packed_fixture();
    let mut actual = packed.report.manifest.clone();

    assert_eq!(
        actual.generator,
        concat!("tapetiles ", env!("CARGO_PKG_VERSION"))
    );
    let inputs: Vec<_> = actual
        .source
        .inputs
        .iter()
        .map(|i| (&i.sha256, i.bytes))
        .collect();
    let trade_files: Vec<_> = expected
        .trades
        .files
        .iter()
        .map(|f| (&f.sha256, f.bytes))
        .collect();
    assert_eq!(inputs, trade_files);
    assert!(
        actual
            .source
            .inputs
            .iter()
            .all(|input| !input.name.contains(['/', '\\']))
    );

    // What is left must be equal once the parts that depend on the writer are gone.
    for manifest in [&mut expected, &mut actual] {
        manifest.generator.clear();
        manifest.source.inputs.clear();
        manifest.trades.files.clear();
        manifest
            .levels
            .iter_mut()
            .for_each(|level| level.files.clear());
        manifest.bins.as_mut().unwrap().files.clear();
    }
    assert_eq!(actual, expected);
}

#[test]
fn notes_match_the_input() {
    let rows = read_all(&fixture(), &manifest_of(&fixture()).trades.files);
    let gaps: Vec<i128> = rows
        .windows(2)
        .map(|pair| pair[1][4] - pair[0][4] - 1)
        .collect();
    let jumps = gaps.iter().filter(|&&skipped| skipped > 0).count();
    let unknown = rows.iter().filter(|row| row[3] == 0).count();
    assert!(jumps > 0 && unknown > 0, "the fixture should cover both");

    let report = &packed_fixture().report;
    assert_eq!(report.id_jumps, jumps as u64);
    assert_eq!(i128::from(report.ids_skipped), gaps.iter().sum::<i128>());
    assert_eq!(report.unknown_sides, unknown as u64);
    assert_eq!(report.shortened_times, 0);
    assert!(report.dropped_levels.is_empty());
}

/// The same trades as text must give the very same files as from Parquet.
#[test]
fn csv_and_parquet_inputs_give_identical_files() {
    let manifest = manifest_of(&fixture());
    let mut text = String::from("id,time,price,qty,side\n");
    for row in read_all(&fixture(), &manifest.trades.files) {
        let price = decimal::format(row[1], manifest.price_decimals.into());
        let qty = decimal::format(row[2], manifest.qty_decimals.into());
        let side = ["", "buy", "sell"][usize::try_from(row[3]).unwrap()];
        writeln!(text, "{},{},{price},{qty},{side}", row[4], row[0]).unwrap();
    }
    let inputs = Inputs::new();
    let columns = ColumnMap {
        side: Some("side".into()),
        id: Some("id".into()),
        side_words: SideWords::default(),
        time_unit: TimeUnit::Micros,
        ..ColumnMap::default()
    };
    let csv = CsvSource::new(vec![inputs.file("trades.csv", text)], columns);

    let from_csv = pack_new(&csv, &fixture_options()).unwrap().report.manifest;
    let from_parquet = &packed_fixture().report.manifest;
    assert_eq!(tables(&from_csv), tables(from_parquet));
}

#[test]
fn packing_twice_gives_identical_bytes() {
    let first = packed_fixture();
    let second = pack_new(&fixture_source(), &fixture_options()).unwrap();
    let files = snapshot(&first.root);
    assert!(files.len() > 20);
    assert!(files == snapshot(&second.root), "the two datasets differ");
}
