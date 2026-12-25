//! Corrupt files must give an error or readable rows, never a panic or a huge allocation.

#![allow(clippy::unwrap_used, reason = "a failed helper should fail the test")]

mod common;

use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};

use common::{Sandbox, TRADE_SCHEMA, parquet, replace, settings, trade_columns};
use tapetiles_core::Trade;
use tapetiles_read::{Dataset, Error};

fn poke(file: &mut File, at: usize, bytes: &[u8]) {
    file.seek(SeekFrom::Start(at as u64)).unwrap();
    file.write_all(bytes).unwrap();
}

/// Overwrites one byte in every `step` in several ways and reads the file each time.
///
/// The reader turns a panic in the Parquet library into an error, so this looks for that error.
fn corrupt_bytes(
    sandbox: &Sandbox,
    path: &str,
    step: usize,
    read: impl Fn() -> Result<usize, Error>,
) {
    let original = fs::read(sandbox.path(path)).unwrap();
    let mut file = OpenOptions::new()
        .write(true)
        .open(sandbox.path(path))
        .unwrap();
    let mut errors = 0;
    for (at, &byte) in original.iter().enumerate().step_by(step) {
        for changed in [0, 0xff, byte ^ 1, byte ^ 0x80] {
            poke(&mut file, at, &[changed]);
            if let Err(error) = read() {
                errors += 1;
                let error = format!("{error} {error:?}");
                assert!(!error.contains("panic"), "byte {at} as {changed}: {error}");
            }
        }
        poke(&mut file, at, &[byte]);
    }
    let least = original.len() / step;
    assert!(errors > least, "only {errors} corruptions were noticed");
    assert!(read().is_ok());
}

fn count<T>(rows: impl Iterator<Item = Result<T, Error>>) -> Result<usize, Error> {
    let mut total = 0;
    for row in rows {
        row?;
        total += 1;
    }
    Ok(total)
}

fn corrupt_bars(step: usize) {
    let mut sandbox = Sandbox::new();
    let path = sandbox.level("1d").files[0].path.clone();
    let dataset = sandbox.open();
    let day = "1d".parse().unwrap();
    corrupt_bytes(&sandbox, &path, step, || {
        count(dataset.bars(day, 0..i64::MAX))
    });
}

fn corrupt_trades(step: usize) {
    let (sandbox, dataset) = with_few_trades(60);
    let path = sandbox.manifest.trades.files[0].path.clone();
    corrupt_bytes(&sandbox, &path, step, || count(dataset.trades(0..i64::MAX)));
}

#[test]
fn corrupt_files_never_panic() {
    corrupt_bars(23);
    corrupt_trades(23);
}

#[test]
#[ignore = "takes minutes; run it after changing how pages or footers are checked"]
fn no_corrupt_byte_causes_a_panic() {
    corrupt_bars(1);
    corrupt_trades(1);
}

/// A dataset whose only trade file holds the first `rows` trades of the fixture.
fn with_few_trades(rows: usize) -> (Sandbox, Dataset) {
    let mut sandbox = Sandbox::new();
    let trades: Vec<Trade> = sandbox
        .open()
        .trades(0..i64::MAX)
        .take(rows)
        .collect::<Result<_, _>>()
        .unwrap();
    let bytes = parquet(TRADE_SCHEMA, settings(), &[trade_columns(&trades)]);
    let folder = sandbox.folder.path().to_owned();
    let manifest = &mut sandbox.manifest;
    manifest.trades.files.truncate(1);
    let file = &mut manifest.trades.files[0];
    file.rows = rows as u64;
    file.last = trades[rows - 1].ts;
    (manifest.trades.rows, manifest.last) = (file.rows, file.last);
    replace(&folder, file, &bytes);
    let dataset = sandbox.open();
    (sandbox, dataset)
}

#[test]
fn a_page_that_claims_a_huge_size_is_refused_before_allocating() {
    let sandbox = Sandbox::new();
    let dataset = sandbox.open();
    let january = &sandbox.manifest.trades.files[1];
    let mut bytes = fs::read(sandbox.path(&january.path)).unwrap();
    // The first page header starts after the 4-byte marker: page type, then the size of the page
    // once decompressed, here in three bytes.
    assert_eq!((&bytes[4..7], bytes[7] >> 7), (&[0x15, 0x00, 0x15][..], 1));
    assert_eq!((bytes[8] >> 7, bytes[9] >> 7), (1, 0));
    bytes[7..10].copy_from_slice(&[0xfe, 0xff, 0x7f]);
    fs::write(sandbox.path(&january.path), bytes).unwrap();

    let error = count(dataset.trades(january.first..january.first + 1)).unwrap_err();
    let expected = "column ts of row group 0 has a page too large for 16384 rows";
    assert!(error.to_string().ends_with(expected), "{error}");
}

#[test]
fn sizes_in_the_manifest_are_not_trusted_either() {
    let mut sandbox = Sandbox::new();
    let file = &mut sandbox.level("1d").files[0];
    file.bytes = (1 << 53) - 1;
    file.footer_bytes = file.bytes - 1;
    let dataset = sandbox.open();
    let error = count(dataset.bars("1d".parse().unwrap(), 0..i64::MAX)).unwrap_err();
    assert!(matches!(error, Error::Layout { .. }), "{error}");
}
