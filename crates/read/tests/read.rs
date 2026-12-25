//! Reads the reference fixture and compares it with calculations made here.

#![allow(clippy::unwrap_used, reason = "a failed helper should fail the test")]

mod common;

use std::ops::Range;
use std::sync::LazyLock;

use common::{
    BIN_SCHEMA, MINUTE, SECOND, Sandbox, bin_columns, fixture, naive_bars, naive_bins, parquet,
    replace, settings,
};
use tapetiles_core::{Bar, Bin, Timeframe, Trade};
use tapetiles_read::{Dataset, Error};

const HOUR: i64 = 60 * MINUTE;
const EVERYTHING: Range<i64> = i64::MIN..i64::MAX;

static DATASET: LazyLock<Dataset> = LazyLock::new(|| Dataset::open(fixture()).unwrap());
static TRADES: LazyLock<Vec<Trade>> = LazyLock::new(|| trades(EVERYTHING));

fn trades(range: Range<i64>) -> Vec<Trade> {
    DATASET.trades(range).collect::<Result<_, _>>().unwrap()
}

fn bars(dataset: &Dataset, timeframe: &str, range: Range<i64>) -> Vec<Bar> {
    dataset
        .bars(timeframe.parse().unwrap(), range)
        .collect::<Result<_, _>>()
        .unwrap()
}

/// Ranges around every awkward place: shared timestamps, row group and file boundaries, a halt,
/// nothing at all, and times far outside the data.
fn ranges() -> Vec<Range<i64>> {
    let all = &*TRADES;
    let first = all[0].ts;
    let last = all[all.len() - 1].ts;
    let shared = all
        .windows(3)
        .position(|trio| trio[0].ts == trio[2].ts)
        .map(|index| all[index].ts)
        .unwrap();
    let january = all[5_366].ts;
    let second_group = all[5_366 + 16_384].ts;
    let mut ranges = vec![
        EVERYTHING,
        first..last,
        first..last + 1,
        last..last + 1,
        first..first,
        shared..shared + 1,
        shared - 1..shared,
        shared + 1..shared + HOUR,
        january - HOUR..january,
        january - HOUR..january + 1,
        second_group..second_group + 1,
        second_group - 1..second_group + HOUR,
        1_704_866_400_000_000..1_704_877_200_000_000,
        0..first,
        last + 1..i64::MAX,
        i64::MIN..0,
        i64::MAX - 1..i64::MAX,
    ];
    ranges.push(Range {
        start: last,
        end: first,
    });
    ranges
}

#[test]
fn trades_match_an_independent_reader() {
    // Totals computed with pyarrow.
    let all = &*TRADES;
    let sum = |get: fn(&Trade) -> i128| all.iter().map(get).sum::<i128>();
    let side = |code| all.iter().filter(|trade| trade.side.code() == code).count();
    assert_eq!(all.len(), 96_751);
    assert_eq!(sum(|trade| trade.ts.into()), 165_001_452_936_208_933_979);
    assert_eq!(sum(|trade| trade.price.into()), 20_365_320_486);
    assert_eq!(sum(|trade| trade.qty.into()), 321_711_051_391);
    assert_eq!(sum(Trade::notional), 67_689_368_843_342_305);
    assert_eq!(sum(|trade| trade.id.unwrap().into()), 9_727_251_605);
    assert_eq!([side(0), side(1), side(2)], [4_599, 46_132, 46_020]);
}

#[test]
fn trade_ranges_are_half_open() {
    for range in ranges() {
        let expected: Vec<Trade> = TRADES
            .iter()
            .filter(|trade| range.contains(&trade.ts))
            .copied()
            .collect();
        assert_eq!(trades(range.clone()), expected, "{range:?}");
    }
}

#[test]
fn bars_match_the_trades_for_any_timeframe() {
    for name in [
        "1s", "7s", "10s", "1m", "5m", "7m", "15m", "30m", "90m", "4h", "1d", "3d",
    ] {
        let timeframe: Timeframe = name.parse().unwrap();
        let expected = naive_bars(&TRADES, timeframe.step());
        for range in ranges() {
            let expected: Vec<Bar> = expected
                .iter()
                .filter(|bar| range.contains(&bar.ts))
                .copied()
                .collect();
            assert_eq!(
                bars(&DATASET, name, range.clone()),
                expected,
                "{name} {range:?}"
            );
        }
    }
}

#[test]
fn bars_use_the_coarsest_level_that_divides_the_timeframe() {
    for (timeframe, level) in [
        ("1s", "1s"),
        ("7s", "1s"),
        ("20s", "10s"),
        ("7m", "1m"),
        ("15m", "5m"),
        ("2h", "30m"),
        ("1d", "1d"),
        ("7d", "1d"),
    ] {
        let source = DATASET.source_level(timeframe.parse().unwrap()).unwrap();
        assert_eq!(source.name, level, "{timeframe}");
    }
}

#[test]
fn bars_come_from_trades_when_no_level_divides_the_timeframe() {
    let mut sandbox = Sandbox::new();
    sandbox.manifest.levels.retain(|level| level.step >= MINUTE);
    let dataset = sandbox.open();
    let timeframe: Timeframe = "7s".parse().unwrap();
    assert!(dataset.source_level(timeframe).is_none());

    let expected = naive_bars(&TRADES, 7 * SECOND);
    assert_eq!(bars(&dataset, "7s", EVERYTHING), expected);
    let middle = expected[2_000].ts..expected[2_100].ts + 1;
    assert_eq!(bars(&dataset, "7s", middle), expected[2_000..=2_100]);
}

#[test]
fn bins_match_the_trades() {
    let expected = naive_bins(&TRADES);
    for range in ranges() {
        let found: Vec<_> = DATASET
            .bins(range.clone())
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let expected: Vec<_> = expected
            .iter()
            .filter(|bin| range.contains(&bin.ts))
            .copied()
            .collect();
        assert_eq!(found, expected, "{range:?}");
    }
}

#[test]
fn two_files_may_share_a_minute_of_bins() {
    let mut sandbox = Sandbox::new();
    let folder = sandbox.folder.path().to_owned();
    let mut expected = naive_bins(&TRADES[..5_000]);
    // The lower edge of a bin may be zero.
    expected[0].price = 0;
    let cut = (1..expected.len())
        .find(|&row| expected[row].ts == expected[row - 1].ts)
        .unwrap();
    let shared = expected[cut].ts;

    let bins = sandbox.manifest.bins.as_mut().unwrap();
    bins.rows = expected.len() as u64;
    let parts = [&expected[..cut], &expected[cut..]];
    bins.files.truncate(parts.len());
    for (file, rows) in bins.files.iter_mut().zip(parts) {
        file.rows = rows.len() as u64;
        (file.first, file.last) = (rows[0].ts, rows[rows.len() - 1].ts);
        let bytes = parquet(BIN_SCHEMA, settings(), &[bin_columns(rows)]);
        replace(&folder, file, &bytes);
    }
    let dataset = sandbox.open();
    for range in [EVERYTHING, shared..shared + 1] {
        let found: Vec<Bin> = dataset
            .bins(range.clone())
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let expected = expected.iter().filter(|bin| range.contains(&bin.ts));
        assert!(found.iter().eq(expected), "{range:?}");
    }
}

#[test]
fn asking_for_bins_that_do_not_exist_is_an_error() {
    let mut sandbox = Sandbox::new();
    sandbox.manifest.bins = None;
    assert!(matches!(sandbox.open().bins(0..1), Err(Error::NoBins)));
}

#[test]
fn an_unreadable_manifest_names_the_file() {
    let sandbox = Sandbox::new();
    let open = |text: &str| {
        std::fs::write(sandbox.path("manifest.json"), text).unwrap();
        Dataset::open(sandbox.folder.path()).unwrap_err()
    };
    let error = open("{");
    assert!(matches!(error, Error::Json { .. }));
    assert!(error.to_string().contains("manifest.json"), "{error}");

    let mut newer = sandbox.manifest.clone();
    newer.version = 2;
    let error = open(&serde_json::to_string(&newer).unwrap());
    assert!(matches!(error, Error::Manifest { .. }), "{error}");

    std::fs::remove_file(sandbox.path("manifest.json")).unwrap();
    let error = Dataset::open(sandbox.folder.path()).unwrap_err();
    assert!(matches!(error, Error::Io { .. }), "{error}");
}

#[test]
fn only_the_files_and_row_groups_in_range_are_read() {
    let sandbox = Sandbox::new();
    let dataset = sandbox.open();
    let files = &sandbox.manifest.trades.files;
    std::fs::remove_file(sandbox.path(&files[0].path)).unwrap();
    std::fs::remove_file(sandbox.path(&files[2].path)).unwrap();

    // Break the last row group of January. Earlier rows must still be readable.
    let mut bytes = std::fs::read(sandbox.path(&files[1].path)).unwrap();
    let last_group = bytes.len() - 30_000;
    bytes[last_group..last_group + 20_000].fill(0xff);
    std::fs::write(sandbox.path(&files[1].path), bytes).unwrap();

    let january = files[1].first..files[1].first + 24 * HOUR;
    let expected: Vec<Trade> = TRADES
        .iter()
        .filter(|trade| january.contains(&trade.ts))
        .copied()
        .collect();
    let found: Vec<Trade> = dataset.trades(january).collect::<Result<_, _>>().unwrap();
    assert_eq!(found, expected);

    let mut rest = dataset.trades(files[1].last..i64::MAX);
    let error = rest.next().unwrap().unwrap_err();
    assert!(error.to_string().contains(&files[1].path), "{error}");
    assert!(rest.next().is_none(), "an iterator must end after an error");
}
