//! Damages copies of the reference fixture and checks that every kind of damage is reported.

#![allow(clippy::unwrap_used, reason = "a failed helper should fail the test")]

mod common;

use std::fs;

use common::{
    BAR_SCHEMA, Sandbox, TRADE_SCHEMA, Values, bar_columns, fixture, footer_bytes, naive_bars,
    parquet, replace, settings, trade_columns,
};
use parquet::basic::{Compression, Encoding};
use parquet::file::metadata::ParquetMetaDataReader;
use parquet::file::properties::{EnabledStatistics, WriterPropertiesBuilder, WriterVersion};
use tapetiles_core::{Bar, Trade};
use tapetiles_read::{Dataset, Report, verify};

const DAY: i64 = 86_400_000_000;

fn trades(dataset: &Dataset) -> Vec<Trade> {
    let all = dataset.trades(0..i64::MAX);
    all.collect::<Result<_, _>>().unwrap()
}

/// Verifies a damaged dataset and returns what was reported, one problem per line.
fn problems(sandbox: &Sandbox) -> String {
    lines(&verify(&sandbox.open()))
}

fn lines(report: &Report) -> String {
    assert!(!report.passed(), "the damage was not found");
    assert!(!report.problems.is_empty());
    let lines: Vec<String> = report.problems.iter().map(ToString::to_string).collect();
    lines.join("\n")
}

#[track_caller]
fn assert_reports(found: &str, parts: &[&str]) {
    for part in parts {
        assert!(found.contains(part), "{part:?} is not in:\n{found}");
    }
}

/// Replaces the daily bars by the correct ones after `change`, with matching checksums.
fn with_daily_bars(change: impl FnOnce(&mut Vec<Bar>)) -> Sandbox {
    let mut sandbox = Sandbox::new();
    let mut bars = naive_bars(&trades(&sandbox.open()), DAY);
    change(&mut bars);
    let bytes = parquet(BAR_SCHEMA, settings(), &[bar_columns(&bars)]);
    let folder = sandbox.folder.path().to_owned();
    let level = sandbox.level("1d");
    level.rows = bars.len() as u64;
    let file = &mut level.files[0];
    file.rows = level.rows;
    file.first = bars[0].ts;
    file.last = bars[bars.len() - 1].ts;
    replace(&folder, file, &bytes);
    sandbox
}

/// Rewrites the December trades with the given schema, settings and change.
fn with_december(
    schema: &str,
    settings: WriterPropertiesBuilder,
    change: impl FnOnce(&mut Vec<Trade>),
) -> Sandbox {
    let mut sandbox = Sandbox::new();
    let mut rows = trades(&sandbox.open());
    rows.truncate(5_366);
    change(&mut rows);
    let bytes = parquet(schema, settings, &[trade_columns(&rows)]);
    let folder = sandbox.folder.path().to_owned();
    replace(&folder, &mut sandbox.manifest.trades.files[0], &bytes);
    sandbox
}

#[test]
fn the_reference_fixture_passes() {
    let report = verify(&Dataset::open(fixture()).unwrap());
    assert!(report.passed(), "{:?}", report.problems);
    assert_eq!(report.files, 21);
    assert_eq!(report.trades, 96_751);
    assert_eq!(
        report.bars,
        8_401 + 7_768 + 7_477 + 6_223 + 1_674 + 210 + 35
    );
    assert_eq!(report.bins, 29_747);
}

#[test]
fn files_written_by_the_test_helpers_pass() {
    for sandbox in [
        with_daily_bars(|_| {}),
        with_december(TRADE_SCHEMA, settings(), |_| {}),
        with_december(
            TRADE_SCHEMA,
            settings().set_writer_version(WriterVersion::PARQUET_2_0),
            |_| {},
        ),
    ] {
        let report = verify(&sandbox.open());
        assert!(report.passed(), "{:?}", report.problems);
    }
}

#[test]
fn a_flipped_byte_fails() {
    let sandbox = Sandbox::new();
    let path = &sandbox.manifest.trades.files[1].path;
    let mut bytes = fs::read(sandbox.path(path)).unwrap();
    bytes[100_000] ^= 1;
    fs::write(sandbox.path(path), bytes).unwrap();
    let found = problems(&sandbox);
    assert_reports(
        &found,
        &[path, "SHA-256 is wrong", "expected 16e858c9", "found "],
    );
}

#[test]
fn a_truncated_or_missing_file_fails() {
    let sandbox = Sandbox::new();
    let trades = &sandbox.manifest.trades.files[1].path;
    let bytes = fs::read(sandbox.path(trades)).unwrap();
    fs::write(sandbox.path(trades), &bytes[..500_000]).unwrap();
    let bins = &sandbox.manifest.bins.as_ref().unwrap().files[0].path;
    fs::remove_file(sandbox.path(bins)).unwrap();
    let found = problems(&sandbox);
    assert_reports(
        &found,
        &[
            trades,
            "is 500000 bytes but the manifest says 563413",
            bins,
            "cannot be read",
        ],
    );
}

#[test]
fn two_swapped_files_fail() {
    let sandbox = Sandbox::new();
    let files = &sandbox.manifest.trades.files;
    let (a, b) = (sandbox.path(&files[0].path), sandbox.path(&files[2].path));
    let (first, second) = (fs::read(&a).unwrap(), fs::read(&b).unwrap());
    fs::write(&a, second).unwrap();
    fs::write(&b, first).unwrap();
    assert_reports(&problems(&sandbox), &[&files[0].path, &files[2].path]);

    // Swapping the manifest entries as well keeps every checksum right.
    let mut sandbox = Sandbox::new();
    let files = &mut sandbox.manifest.trades.files;
    let (december, february) = (files[0].clone(), files[2].clone());
    for (target, source) in [(0, &february), (2, &december)] {
        let file = &mut files[target];
        file.path.clone_from(&source.path);
        file.sha256.clone_from(&source.sha256);
        (file.bytes, file.footer_bytes) = (source.bytes, source.footer_bytes);
    }
    let found = problems(&sandbox);
    assert_reports(
        &found,
        &["the file name is wrong", "rows but the manifest says"],
    );
}

#[test]
fn wrong_manifest_numbers_fail() {
    let mut sandbox = Sandbox::new();
    sandbox.manifest.trades.rows += 1;
    sandbox.manifest.trades.files[0].rows += 1;
    assert_reports(
        &problems(&sandbox),
        &["has 5366 rows but the manifest says 5367"],
    );

    let mut sandbox = Sandbox::new();
    sandbox.manifest.trades.files[0].last += 1;
    assert_reports(
        &problems(&sandbox),
        &["last ts at 2023-12-31T23:58:30.742261Z but the manifest says"],
    );

    let mut sandbox = Sandbox::new();
    sandbox.level("4h").files[0].footer_bytes += 1;
    assert_reports(
        &problems(&sandbox),
        &["bars/4h/", "footer is 854 bytes but the manifest says 855"],
    );

    let mut sandbox = Sandbox::new();
    sandbox.manifest.trades.has_ids = false;
    assert_reports(&problems(&sandbox), &["has 5 columns instead of 4"]);
}

#[test]
fn wrong_names_and_levels_fail() {
    let mut sandbox = Sandbox::new();
    let folder = sandbox.folder.path().to_owned();
    let file = &mut sandbox.level("1d").files[0];
    let renamed = file.path.replace("all-000", "all-001");
    fs::rename(folder.join(&file.path), folder.join(&renamed)).unwrap();
    file.path = renamed;
    assert_reports(
        &problems(&sandbox),
        &["the file name is wrong", "bars/1d/all-000-98d1e0f5"],
    );

    let mut sandbox = Sandbox::new();
    sandbox.manifest.levels.retain(|level| level.name != "30m");
    assert_reports(
        &problems(&sandbox),
        &["manifest.json: level 30m is missing"],
    );

    let mut sandbox = Sandbox::new();
    let level = &mut sandbox.manifest.levels[0];
    (level.name, level.step) = ("2s".into(), 2_000_000);
    for file in &mut level.files {
        file.path = file.path.replace("1s", "2s");
    }
    assert_reports(&problems(&sandbox), &["level 2s is not a standard level"]);
}

#[test]
fn any_wrong_field_of_a_bar_fails_even_with_matching_checksums() {
    type Change = fn(&mut Bar);
    let changes: [(&str, Change); 9] = [
        ("open", |bar| bar.open = bar.low),
        ("high", |bar| bar.high += 1),
        ("low", |bar| bar.low -= 1),
        ("close", |bar| bar.close = bar.high),
        ("volume_buy", |bar| bar.volume_buy += 1),
        ("volume_sell", |bar| bar.volume_sell -= 1),
        ("volume_unknown", |bar| bar.volume_unknown += 1),
        ("count", |bar| bar.count += 1),
        ("notional", |bar| bar.notional += 1),
    ];
    for (field, change) in changes {
        let sandbox = with_daily_bars(|bars| change(&mut bars[3]));
        let report = verify(&sandbox.open());
        assert!(!report.passed(), "{field}");
        assert_eq!(report.problems.len(), 1, "{field}: {:?}", report.problems);
        let problem = &report.problems[0];
        assert_eq!(problem.file, sandbox.manifest.levels[6].files[0].path);
        assert_eq!(problem.time, Some(1_703_894_400_000_000 + 3 * DAY));
        assert_eq!(problem.what, format!("bar {field}"));
        let (expected, actual) = problem.values.clone().unwrap();
        assert_ne!(expected, actual);
    }
}

#[test]
fn differences_are_shown_in_real_units() {
    let mut volume = 0;
    let sandbox = with_daily_bars(|bars| {
        volume = bars[0].volume_buy;
        bars[0].volume_buy = volume + 1;
    });
    let units = |value: i64| format!("{}.{:06}", value / 1_000_000, value % 1_000_000);
    let line = format!(
        "2023-12-30T00:00:00Z: bar volume_buy: expected {}, found {}",
        units(volume),
        units(volume + 1)
    );
    assert_reports(&problems(&sandbox), &[&line]);
}

#[test]
fn missing_and_extra_bars_fail() {
    let sandbox = with_daily_bars(|bars| {
        bars.remove(5);
    });
    assert_eq!(
        problems(&sandbox).split_once(": ").unwrap().1,
        "2024-01-04T00:00:00Z: bar is missing"
    );
    let sandbox = with_daily_bars(|bars| {
        bars.pop();
    });
    assert_reports(
        &problems(&sandbox),
        &["2024-02-02T00:00:00Z: bar is missing"],
    );
    let sandbox = with_daily_bars(|bars| {
        let last = bars[bars.len() - 1];
        bars.push(Bar {
            ts: last.ts + DAY,
            ..last
        });
    });
    assert_reports(
        &problems(&sandbox),
        &["2024-02-03T00:00:00Z: bar is stored but has no trades"],
    );
}

#[test]
fn a_changed_trade_is_found_through_its_bars_and_bins() {
    let sandbox = with_december(TRADE_SCHEMA, settings(), |trades| trades[700].qty += 1);
    let report = verify(&sandbox.open());
    let found = lines(&report);
    for folder in [
        "bars/1s/",
        "bars/10s/",
        "bars/1m/",
        "bars/5m/",
        "bars/30m/",
        "bars/4h/",
        "bars/1d/",
        "bins/1m/",
    ] {
        assert_reports(&found, &[folder]);
    }
}

#[test]
fn rows_that_break_the_rules_fail() {
    type Change = fn(&mut Vec<Trade>);
    let changes: [(&str, Change); 5] = [
        (
            "row 100: price 0 (scaled) must be greater than 0",
            |trades| trades[100].price = 0,
        ),
        (
            "row 100: quantity -1 (scaled) must be 0 or greater",
            |trades| trades[100].qty = -1,
        ),
        ("is before the previous", |trades| {
            trades[100].ts = trades[99].ts - 1;
        }),
        ("does not follow the previous id", |trades| {
            trades[100].id = trades[99].id;
        }),
        ("row 0: trade id -1 must be 0 or greater", |trades| {
            trades[0].id = Some(-1);
        }),
    ];
    for (expected, change) in changes {
        let sandbox = with_december(TRADE_SCHEMA, settings(), change);
        assert_reports(&problems(&sandbox), &["trades/2023-12-000-", expected]);
    }

    let sandbox = with_daily_bars(|bars| bars[2].ts += 1);
    assert_reports(
        &problems(&sandbox),
        &["row 2: ts ", "is not the start of a 1d step"],
    );
    let sandbox = with_daily_bars(|bars| bars[2].low = 0);
    assert_reports(&problems(&sandbox), &["row 2: prices 0 to "]);
    let sandbox = with_daily_bars(|bars| bars[2].low = bars[2].high + 1);
    assert_reports(&problems(&sandbox), &["row 2: open"]);
}

#[test]
fn an_unknown_side_fails() {
    let mut sandbox = Sandbox::new();
    let mut rows = trades(&sandbox.open());
    rows.truncate(5_366);
    let mut columns = trade_columns(&rows);
    if let Values::Int32(sides) = &mut columns[3] {
        sides[7] = 3;
    }
    let bytes = parquet(TRADE_SCHEMA, settings(), &[columns]);
    let folder = sandbox.folder.path().to_owned();
    replace(&folder, &mut sandbox.manifest.trades.files[0], &bytes);
    assert_reports(&problems(&sandbox), &["row 7: side 3 is not 0, 1 or 2"]);
}

#[test]
fn other_parquet_settings_fail() {
    let cases = [
        (
            settings().set_compression(Compression::UNCOMPRESSED),
            "is not compressed with Snappy",
        ),
        (
            settings().set_column_encoding("price".into(), Encoding::PLAIN),
            "column price of row group 0 uses encoding PLAIN instead of DELTA_BINARY_PACKED",
        ),
        (
            settings().set_column_dictionary_enabled("side".into(), false),
            "column side of row group 0 has no dictionary page",
        ),
        (
            settings().set_column_dictionary_enabled("qty".into(), true),
            "column qty of row group 0 has a dictionary page where its data page belongs",
        ),
        (
            settings()
                .set_data_page_row_count_limit(1_000)
                .set_write_batch_size(500),
            "must hold its 5366 rows in one data page",
        ),
        (
            settings().set_column_statistics_enabled("ts".into(), EnabledStatistics::None),
            "has no ts statistics",
        ),
        (
            settings().set_column_statistics_enabled("price".into(), EnabledStatistics::Chunk),
            "has statistics, which only ts may have",
        ),
        (
            settings().set_offset_index_disabled(false),
            "has a page index or bloom filter",
        ),
    ];
    for (settings, expected) in cases {
        let sandbox = with_december(TRADE_SCHEMA, settings, |_| {});
        assert_reports(&problems(&sandbox), &["trades/2023-12-000-", expected]);
    }
}

/// Position of the only place where a file has these bytes.
fn find(file: &[u8], bytes: &[u8]) -> usize {
    let found: Vec<usize> = (0..file.len())
        .filter(|&at| file[at..].starts_with(bytes))
        .collect();
    assert_eq!(found.len(), 1, "{bytes:?}");
    found[0]
}

/// The Parquet library reads all of these files without an error. Others cannot.
#[test]
fn headers_that_the_library_ignores_are_checked_too() {
    type Damage = fn(&mut Vec<u8>);
    let cases: [(&str, Damage); 6] = [
        // The footer entry of a column chunk starts with its type as a 32-bit number, a list
        // with its encoding and a list with its name. 2 is INT64 and 4 is FLOAT, stored as twice that.
        (
            "the footer describes column price of row group 0, which is stored under another type",
            |file| {
                let at = find(file, b"\x19\x18\x05price") - 4;
                assert_eq!(file[at..at + 3], [0x04, 0x19, 0x15]);
                file[at] = 0x08;
            },
        ),
        ("the footer has a header field of the wrong type", |file| {
            let at = find(file, b"\x19\x18\x05price") - 5;
            assert_eq!(file[at], 0x15);
            file[at] = 0x14;
        }),
        (
            "the footer describes column price of row group 0, which is stored under another type",
            |file| {
                let at = find(file, b"\x19\x18\x05price") + 3;
                file[at] = b'q';
            },
        ),
        // Of all columns only side has a dictionary, so its data page is not its first page.
        (
            "column side of row group 0 has its data page at another place",
            |file| {
                let footer = file.len() - usize::try_from(footer_bytes(file)).unwrap();
                let metadata = &file[footer..file.len() - 8];
                let metadata = ParquetMetaDataReader::decode_metadata(metadata).unwrap();
                let offset = metadata.row_group(0).column(3).data_page_offset();
                let mut field = vec![0x26];
                let mut left = offset * 2;
                while left > 0x7f {
                    field.push(u8::try_from(left & 0x7f).unwrap() | 0x80);
                    left >>= 7;
                }
                field.push(u8::try_from(left).unwrap());
                let at = footer + find(&file[footer..], &field) + 1;
                file[at] ^= 0x02;
            },
        ),
        // The first page header follows the 4-byte marker: page type, then both sizes.
        (
            "column ts of row group 0 has a page of another size than its header says",
            |file| {
                assert_eq!(file[4..7], [0x15, 0x00, 0x15]);
                file[7] += 2;
            },
        ),
        (
            "column ts of row group 0 has a header field of the wrong type",
            |file| {
                // The encodings of two lists of levels, which required columns do not have.
                let encodings = [0x15, 0x06, 0x15, 0x06];
                let at = file.windows(4).position(|bytes| bytes == encodings);
                file[at.unwrap() + 2] = 0x16;
            },
        ),
    ];
    let sandbox = with_december(TRADE_SCHEMA, settings(), |_| {});
    let intact = fs::read(sandbox.path(&sandbox.manifest.trades.files[0].path)).unwrap();
    for (expected, damage) in cases {
        let mut file = intact.clone();
        damage(&mut file);
        let mut sandbox = Sandbox::new();
        let folder = sandbox.folder.path().to_owned();
        replace(&folder, &mut sandbox.manifest.trades.files[0], &file);
        assert_reports(&problems(&sandbox), &["trades/2023-12-000-", expected]);
    }
}

#[test]
fn other_schemas_fail() {
    for (from, to, expected) in [
        (
            "DECIMAL(18,2)",
            "DECIMAL(18,3)",
            "where price REQUIRED INT64 DECIMAL(18, 2) belongs",
        ),
        (
            "REQUIRED INT64 qty",
            "REQUIRED INT64 size",
            "has column \"size\"",
        ),
        ("MICROS,true", "MICROS,false", "TIMESTAMP(MICROS, local)"),
        ("MICROS,true", "NANOS,true", "TIMESTAMP(NANOS, UTC)"),
        (
            "INT64 id;",
            "INT64 id (INTEGER(64,false));",
            "has column \"id\"",
        ),
    ] {
        let schema = TRADE_SCHEMA.replace(from, to);
        assert_ne!(schema, TRADE_SCHEMA);
        let sandbox = with_december(&schema, settings(), |_| {});
        assert_reports(&problems(&sandbox), &["trades/2023-12-000-", expected]);
    }
}

#[test]
fn row_groups_must_be_full() {
    let mut sandbox = Sandbox::new();
    let mut rows = trades(&sandbox.open());
    rows.truncate(5_366);
    let groups = [trade_columns(&rows[..5_000]), trade_columns(&rows[5_000..])];
    let bytes = parquet(TRADE_SCHEMA, settings(), &groups);
    let folder = sandbox.folder.path().to_owned();
    replace(&folder, &mut sandbox.manifest.trades.files[0], &bytes);
    assert_reports(
        &problems(&sandbox),
        &["has 5000 rows in row group 0; every group but the last must have 16384"],
    );
}

#[test]
fn a_flood_of_problems_is_cut_short() {
    let sandbox = with_daily_bars(|bars| bars.iter_mut().for_each(|bar| bar.count += 1));
    let report = verify(&sandbox.open());
    assert!(!report.passed());
    assert!(report.gave_up);
    assert_eq!(report.problems.len(), 20);
}
