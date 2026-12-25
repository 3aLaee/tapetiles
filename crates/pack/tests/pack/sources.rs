//! Text sources, with the quirks and mistakes real files have.

use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;

use sha2::{Digest, Sha256};
use tapetiles_pack::{
    BinanceSpotSource, ColumnMap, CsvSource, PackOptions, SideWords, SourceDetails, TimeUnit,
    TradeSource,
};

use crate::support::*;

fn csv(file: PathBuf, columns: ColumnMap) -> CsvSource {
    CsvSource::new(vec![file], columns)
}

// Generic CSV

#[test]
fn csv_columns_can_be_named_and_ordered_freely() {
    let inputs = Inputs::new();
    let text = "Side,note,Size,When,Px,No\r\nask,\"a b\",0.50,1704067200000,100.10,7\r\nbid,,2,1704067200001,99.9,9\r\n";
    let columns = ColumnMap {
        time: "When".into(),
        price: "Px".into(),
        qty: "Size".into(),
        side: Some("Side".into()),
        id: Some("No".into()),
        time_unit: TimeUnit::Millis,
        side_words: SideWords {
            buy: vec!["ask".into()],
            sell: vec!["bid".into()],
            ..SideWords::default()
        },
    };
    let packed = pack_new(&csv(inputs.file("t.CSV", text), columns), &options()).unwrap();
    let manifest = &packed.report.manifest;
    assert_eq!((manifest.price_decimals, manifest.qty_decimals), (1, 1));
    assert_eq!(
        packed.trades(),
        [[START, 1001, 5, 1, 7], [START + 1_000, 999, 20, 2, 9]]
    );
    assert_eq!((packed.report.id_jumps, packed.report.ids_skipped), (1, 1));
}

#[test]
fn csv_decimals_can_be_fixed_or_found() {
    let inputs = Inputs::new();
    let file = inputs.file(
        "t.csv",
        "time,price,qty\n1704067200,1.250,3\n1704067201,2.5,0.0010\n",
    );
    let source = csv(file, ColumnMap::default());
    let decimals = |price, qty| PackOptions {
        price_decimals: price,
        qty_decimals: qty,
        ..options()
    };
    for (given, expected) in [
        ((None, None), (2, 3)),
        ((Some(4), None), (4, 3)),
        ((None, Some(8)), (2, 8)),
        ((Some(2), Some(3)), (2, 3)),
    ] {
        let packed = pack_new(&source, &decimals(given.0, given.1)).unwrap();
        let manifest = &packed.report.manifest;
        assert_eq!((manifest.price_decimals, manifest.qty_decimals), expected);
        assert_eq!(
            packed.trades()[0][1],
            125 * 10_i128.pow(u32::from(expected.0) - 2)
        );
    }
    let few = pack_new(&source, &decimals(Some(1), Some(3)));
    assert_row_error(few, "t.csv", 2, "price \"1.250\": needs 2 decimals");
}

#[test]
fn csv_mistakes_name_the_file_row_and_reason() {
    let inputs = Inputs::new();
    let good = "1,1704067200,1,1,buy";
    for (row, reason) in [
        ("2,1704067199,1,1,buy", "time goes back"),
        ("1,1704067200,1,1,buy", "id 1 appears twice"),
        ("0,1704067200,1,1,buy", "ids must increase"),
        ("x,1704067200,1,1,buy", "id \"x\""),
        ("-5,1704067200,1,1,buy", "whole numbers of 0 or greater"),
        ("2,1704067200,0,1,buy", "greater than 0"),
        ("2,1704067200,1,-1,buy", "0 or greater"),
        (
            "2,1704067200,1.0e3,1,buy",
            "price \"1.0e3\": not a plain decimal",
        ),
        ("2,1704067200,1,,buy", "quantity \"\""),
        ("2,1704067200,1,1,bid", "side \"bid\" is ambiguous"),
        ("2,1704067200,1,1,long", "side \"long\" is not a known word"),
        (
            "2,2024-01-01,1,1,buy",
            "time \"2024-01-01\" is not a number",
        ),
        ("2,1704067200,1,1", "has 4 columns, but the first row has 5"),
        (
            "2,1704067200,1,0.0000000000000000001,buy",
            "needs 19 decimals; at most 18",
        ),
    ] {
        // Windows line endings and a blank line must not shift the row number.
        let text = format!("id,time,price,qty,side\r\n{good}\r\n\r\n{row}\r\n");
        let source = csv(inputs.file("t.csv", text), full_columns());
        assert_row_error(pack_new(&source, &options()), "t.csv", 3, reason);
    }
}

#[test]
fn csv_files_that_make_no_sense_are_refused() {
    let inputs = Inputs::new();
    let refuse =
        |file, reason| assert_error(pack_new(&csv(file, full_columns()), &options()), reason);
    refuse(inputs.file("a.csv", ""), "is empty");
    refuse(
        inputs.file("b.csv", "time,price,qty\n"),
        "no column named \"side\"",
    );
    refuse(
        inputs.file("c.csv", "time,price,qty,side,id,id\n"),
        "more than one column named \"id\"",
    );
    refuse(inputs.file("d.txt", "time"), "neither a .csv nor a .zip");
    refuse(inputs.file("e.zip", "not a zip"), "e.zip");
    refuse(inputs.path("missing.csv"), "missing.csv");
}

#[test]
fn quotes_may_only_enclose_a_whole_cell() {
    let inputs = Inputs::new();
    let pack = |note: &str, qty: &str| {
        let text = format!("time,\"price\",note,qty\n\"1704067200\",1,{note},{qty}\n");
        pack_new(
            &csv(inputs.file("t.csv", text), ColumnMap::default()),
            &options(),
        )
    };
    let packed = pack("\"\"", "\"15\"").unwrap();
    assert_eq!(packed.trades(), [[START, 1, 15, 0]]);
    for qty in [
        "\"1\"5",
        "\"15",
        "15\"",
        "1\"5",
        "\"\"15\"\"",
        " \"15\"",
        "\"",
    ] {
        let reason = "column 4 has a misplaced quote";
        assert_row_error(pack("", qty), "t.csv", 2, reason);
    }
    // A column that is not used can still move the others.
    let reason = "column 3 has a misplaced quote";
    assert_row_error(pack("\"a, b\"", "15"), "t.csv", 2, reason);
}

#[test]
fn a_file_without_line_breaks_is_not_read_into_memory() {
    let inputs = Inputs::new();
    let text = format!("time,price,qty\n{}", "1704067200,1,1,".repeat(100_000));
    let source = csv(inputs.file("t.csv", text), ColumnMap::default());
    let result = pack_new(&source, &options());
    assert_row_error(result, "t.csv", 2, "longer than 1 MiB");
}

#[test]
fn text_that_is_not_utf8_is_refused() {
    let inputs = Inputs::new();
    let file = inputs.file("t.csv", b"time,price,qty\n1704067200,1\xff,1\n");
    let result = pack_new(&csv(file, ColumnMap::default()), &options());
    assert_row_error(result, "t.csv", 2, "column 2 is not UTF-8");
}

#[test]
fn times_finer_than_a_microsecond_are_only_cut_on_request() {
    let inputs = Inputs::new();
    let whole = "time,price,qty\n1704067200000001000,1,1\n";
    let whole = csv(inputs.file("whole.csv", whole), ColumnMap::default());
    let fine = "time,price,qty\n1704067200000001000,1,1\n1704067200000002999,1,1\n";
    let fine = csv(inputs.file("fine.csv", fine), ColumnMap::default());
    let refused = pack_new(&fine, &options());
    assert_row_error(refused, "fine.csv", 3, "--shorten-times");

    let shorten = |changes: Option<&str>| PackOptions {
        shorten_times: true,
        source: SourceDetails {
            changes: changes.map(str::to_owned),
            ..SourceDetails::default()
        },
        ..options()
    };
    let packed = pack_new(&fine, &shorten(None)).unwrap();
    let times: Vec<i128> = packed.trades().iter().map(|row| row[0] - START).collect();
    assert_eq!(times, [1, 2]);
    assert_eq!(packed.report.shortened_times, 1);

    let changes = |source, given| {
        let packed = pack_new(source, &shorten(given)).unwrap();
        packed.report.manifest.source.changes
    };
    let cut = "Times were cut to whole microseconds.";
    assert_eq!(changes(&fine, None).as_deref(), Some(cut));
    for given in ["Test trades removed", "Test trades removed. "] {
        let expected = format!("Test trades removed. {cut}");
        assert_eq!(changes(&fine, Some(given)), Some(expected));
    }
    // Nothing was cut, so nothing may claim that it was.
    assert_eq!(changes(&whole, None), None);
    assert_eq!(
        changes(&whole, Some("Unchanged")).as_deref(),
        Some("Unchanged")
    );
}

// Zip archives

#[test]
fn a_zip_is_read_entry_by_entry() {
    let inputs = Inputs::new();
    let file = inputs.zip(
        "t.zip",
        &[
            ("day/1.csv", "time,price,qty\n1704067200,1,1\n"),
            ("day/2.csv", "qty,price,time\n2,3,1704067201\n"),
        ],
    );
    let packed = pack_new(&csv(file.clone(), ColumnMap::default()), &options()).unwrap();
    assert_eq!(
        packed.trades(),
        [[START, 1, 1, 0], [START + 1_000_000, 3, 2, 0]]
    );
    let recorded = &packed.report.manifest.source.inputs;
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].name, "t.zip");
    assert_eq!(recorded[0].bytes, file.metadata().unwrap().len());
}

#[test]
fn zip_mistakes_name_the_entry() {
    let inputs = Inputs::new();
    let good = ("1.csv", "time,price,qty\n1704067200,1,1\n");
    let pack = |file| pack_new(&csv(file, ColumnMap::default()), &options());

    let bad = inputs.zip(
        "bad.zip",
        &[good, ("2.csv", "time,price,qty\n1704067200,1,1\n1,1,1\n")],
    );
    assert_row_error(pack(bad), "bad.zip/2.csv", 3, "too small to tell its unit");
    let backwards = inputs.zip(
        "back.zip",
        &[good, ("0.csv", "time,price,qty\n1704067199,1,1\n")],
    );
    assert_row_error(pack(backwards), "back.zip/0.csv", 2, "time goes back");
    assert_error(
        pack(inputs.zip("odd.zip", &[good, ("readme.txt", "hi")])),
        "odd.zip/readme.txt",
    );
    assert_error(pack(inputs.zip("empty.zip", &[])), "holds no .csv file");
}

/// Writes an archive and replaces every `from` in its bytes, for what the crate refuses to write.
fn forged_zip(inputs: &Inputs, entries: &[(&str, &str)], from: &[u8], to: &[u8]) -> PathBuf {
    let mut bytes = fs::read(inputs.zip("intact.zip", entries)).unwrap();
    let places: Vec<usize> = bytes
        .windows(from.len())
        .enumerate()
        .filter(|(_, window)| *window == from)
        .map(|(at, _)| at)
        .collect();
    assert!(!places.is_empty());
    for at in places {
        bytes[at..at + to.len()].copy_from_slice(to);
    }
    inputs.file("forged.zip", bytes)
}

#[test]
fn a_zip_cannot_hide_a_file() {
    let inputs = Inputs::new();
    let entries = [
        ("1.csv", "time,price,qty\n1704067200,1,1\n"),
        ("2.csv", "time,price,qty\n1704067201,1,1\n"),
    ];
    let pack = |file| pack_new(&csv(file, ColumnMap::default()), &options());
    assert_eq!(
        pack(inputs.zip("t.zip", &entries)).unwrap().trades().len(),
        2
    );

    let twice = forged_zip(&inputs, &entries, b"2.csv", b"1.csv");
    assert_error(pack(twice), "two files with the same name");
    let folder = forged_zip(&inputs, &entries, b"2.csv", b"2csv/");
    assert_error(pack(folder), "2csv/: is not a .csv file");
    // The end record counts the files on this disk and in total, 2 bytes each.
    let end = b"PK\x05\x06\0\0\0\0";
    let uncounted = [&end[..], &[1, 0, 1, 0]].concat();
    let uncounted = forged_zip(&inputs, &entries, end, &uncounted);
    assert_error(pack(uncounted), "holds more files than it says");
}

#[test]
fn empty_folders_in_a_zip_are_skipped() {
    let inputs = Inputs::new();
    let path = inputs.path("t.zip");
    let mut archive = zip::ZipWriter::new(File::create(&path).unwrap());
    let plain = zip::write::SimpleFileOptions::default();
    archive.add_directory("day", plain).unwrap();
    archive.start_file("day/1.csv", plain).unwrap();
    archive
        .write_all(b"time,price,qty\n1704067200,1,1\n")
        .unwrap();
    archive.finish().unwrap();
    let packed = pack_new(&csv(path, ColumnMap::default()), &options()).unwrap();
    assert_eq!(packed.trades().len(), 1);
}

#[test]
fn a_damaged_zip_is_refused() {
    let inputs = Inputs::new();
    let rows: String = (0..2_000)
        .map(|i| format!("{},{},1\n", YEAR_2024 + i, i % 97 + 1))
        .collect();
    let path = inputs.zip("t.zip", &[("1.csv", &format!("time,price,qty\n{rows}"))]);
    let mut bytes = fs::read(&path).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x10;
    let damaged = inputs.file("damaged.zip", bytes);
    assert!(pack_new(&csv(damaged, ColumnMap::default()), &options()).is_err());
    pack_new(&csv(path, ColumnMap::default()), &options()).unwrap();
}

// Binance spot

const HEADER: &str = "id,price,qty,quote_qty,time,is_buyer_maker,is_best_match\n";

fn binance(files: Vec<PathBuf>) -> BinanceSpotSource {
    BinanceSpotSource::new(files)
}

#[test]
fn binance_header_units_and_sides() {
    let inputs = Inputs::new();
    // The last trades of 2024 are in milliseconds, the first of 2025 in microseconds.
    let december = "1,42283.58000000,0.00100000,42.28358000,1735689599999,True,True\n";
    let january =
        format!("{HEADER}2,42283.60000000,0.00200000,84.56720000,1735689600000123,false,true\n");
    let files = vec![
        inputs.file("a.csv", december),
        inputs.zip("b.zip", &[("b.csv", &january)]),
    ];
    let packed = pack_new(&binance(files), &options()).unwrap();
    let manifest = &packed.report.manifest;
    assert_eq!((manifest.price_decimals, manifest.qty_decimals), (2, 3));
    assert_eq!(
        packed.trades(),
        [
            [1_735_689_599_999_000, 4_228_358, 1, 2, 1],
            [1_735_689_600_000_123, 4_228_360, 2, 1, 2],
        ]
    );
    let partitions: Vec<&str> = manifest
        .trades
        .files
        .iter()
        .map(|file| &file.path[7..14])
        .collect();
    assert_eq!(partitions, ["2024-12", "2025-01"]);
    assert!(manifest.trades.has_ids);
    assert_eq!(manifest.source.name, "Binance spot trades");
    assert!(binance(vec![]).terms().unwrap().contains("local use"));
}

#[test]
fn binance_units_may_change_inside_one_file() {
    let inputs = Inputs::new();
    let text = "1,1,1,1,1735689599999,true,true\n2,1,1,1,1735689600000000,true,true\n";
    let packed = pack_new(&binance(vec![inputs.file("a.csv", text)]), &options()).unwrap();
    let times: Vec<i128> = packed.trades().iter().map(|row| row[0]).collect();
    assert_eq!(times, [1_735_689_599_999_000, 1_735_689_600_000_000]);
}

#[test]
fn binance_mistakes_name_the_row() {
    let inputs = Inputs::new();
    let good = "5,1.5,2,3,1735689600000,true,true\n";
    for (row, reason) in [
        (
            "6,1.5,2,3,1735689600000,maybe,true",
            "is_buyer_maker \"maybe\"",
        ),
        ("6,1.5,2,3,1735689600000,true,tr", "is_best_match \"tr\""),
        (
            "6,1.5,2,3,1735689600,true,true",
            "neither milliseconds nor microseconds",
        ),
        ("5,1.5,2,3,1735689600000,true,true", "id 5 appears twice"),
        ("4,1.5,2,3,1735689600000,true,true", "ids must increase"),
        ("6,1.5,2,3,1735689599999,true,true", "time goes back"),
        ("6,1.5,2", "has 3 columns"),
    ] {
        let source = binance(vec![inputs.file("t.csv", format!("{HEADER}{good}{row}\n"))]);
        assert_row_error(pack_new(&source, &options()), "t.csv", 3, reason);
        let source = binance(vec![inputs.file("t.csv", format!("{good}{row}\n"))]);
        assert_row_error(pack_new(&source, &options()), "t.csv", 2, reason);
    }
}

#[test]
fn other_binance_files_are_refused() {
    let inputs = Inputs::new();
    let futures = inputs.file("f.csv", "1,1,1,1,1735689600000,true\n");
    assert_error(
        pack_new(&binance(vec![futures]), &options()),
        "has 6 columns",
    );
    let header = inputs.file("h.csv", "a,b,c,d,e,f,g\n1,1,1,1,1735689600000,true,true\n");
    assert_row_error(
        pack_new(&binance(vec![header]), &options()),
        "h.csv",
        1,
        "\"g\"",
    );
}

#[test]
fn files_out_of_order_are_refused() {
    let inputs = Inputs::new();
    let a = inputs.file("a.csv", "1,1,1,1,1735689600000,true,true\n");
    let b = inputs.file("b.csv", "2,1,1,1,1735689700000,true,true\n");
    pack_new(&binance(vec![a.clone(), b.clone()]), &options()).unwrap();
    let swapped = pack_new(&binance(vec![b, a]), &options());
    assert_row_error(swapped, "a.csv", 1, "time goes back");
}

#[test]
fn a_published_checksum_is_verified() {
    let inputs = Inputs::new();
    let text = "1,1,1,1,1735689600000,true,true\n";
    let file = inputs.file("t.csv", text);
    let hash: String = Sha256::digest(text)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();

    inputs.file("t.csv.CHECKSUM", format!("{hash}  t.csv\n"));
    let packed = pack_new(&binance(vec![file.clone()]), &options()).unwrap();
    assert_eq!(packed.report.manifest.source.inputs[0].sha256, hash);

    inputs.file("t.csv.CHECKSUM", format!("{}  t.csv\n", "0".repeat(64)));
    assert_error(
        pack_new(&binance(vec![file.clone()]), &options()),
        "does not match its published checksum",
    );
    inputs.file("t.csv.CHECKSUM", "<html>not found</html>");
    assert_error(
        pack_new(&binance(vec![file]), &options()),
        "does not start with a SHA-256",
    );
}
