use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use clap::{Args, ValueEnum};
use tapetiles_core::Timeframe;
use tapetiles_core::decimal;
use tapetiles_core::manifest::DataFile;
use tapetiles_pack::{
    BinanceSpotSource, ColumnMap, CsvSource, PackOptions, ParquetSource, Pass, Progress, Report,
    SideWords, SourceDetails, TimeUnit, TradeSource, read_gaps, unfinished_runs,
};
use tapetiles_read::format_utc;

use crate::text::grouped;

/// Turn trade files into a zoomable dataset
#[derive(Debug, Args)]
pub struct PackArgs {
    /// Input files, in time order
    #[arg(required = true, value_name = "FILE")]
    files: Vec<PathBuf>,
    /// What kind of files they are
    #[arg(long, value_enum)]
    source: SourceKind,
    /// Name of the instrument, such as BTC-USDT
    #[arg(long)]
    symbol: String,
    /// Folder to create. It must not exist yet, or be empty
    #[arg(short, long, value_name = "FOLDER")]
    output: PathBuf,
    /// Decimals to keep for prices. Without it, the fewest that are exact
    #[arg(long, value_name = "COUNT")]
    price_decimals: Option<u8>,
    /// Decimals to keep for quantities. Without it, the fewest that are exact
    #[arg(long, value_name = "COUNT")]
    qty_decimals: Option<u8>,
    /// Also store volume by price, in steps of this many price units, such as 0.5
    #[arg(long, value_name = "PRICE")]
    bin_size: Option<String>,
    /// Cut times finer than a microsecond, which are refused otherwise. The dataset says so
    #[arg(long)]
    shorten_times: bool,
    /// JSON list of periods known to be incomplete, written as in the manifest
    #[arg(long, value_name = "FILE")]
    gaps: Option<PathBuf>,
    #[command(flatten)]
    details: DetailArgs,
    #[command(flatten)]
    columns: Option<ColumnArgs>,
    /// Accept floating-point Parquet columns, using the shortest decimal that gives the same
    /// float. Exact for values of up to 15 digits that were never calculated with
    #[arg(long, help_heading = "Columns, for csv and parquet")]
    allow_floats: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum SourceKind {
    /// CSV files with a header row, plain or in a .zip
    Csv,
    /// Parquet files with one row per trade
    Parquet,
    /// Binance spot `trades` files as downloaded, .zip or .csv
    BinanceSpot,
}

#[derive(Debug, Args)]
#[command(next_help_heading = "Recorded in the dataset")]
struct DetailArgs {
    /// Asset being traded, such as BTC
    #[arg(long, value_name = "ASSET")]
    base: Option<String>,
    /// Asset prices are given in, such as USDT
    #[arg(long, value_name = "ASSET")]
    quote: Option<String>,
    /// Name of the data source
    #[arg(long, value_name = "TEXT")]
    source_name: Option<String>,
    /// Say that the trades were generated and never happened
    #[arg(long)]
    synthetic: bool,
    /// Where the data can be found
    #[arg(long)]
    url: Option<String>,
    /// Licence of the data, such as CC-BY-4.0
    #[arg(long, value_name = "NAME")]
    licence: Option<String>,
    /// Credit the licence asks for
    #[arg(long, value_name = "TEXT")]
    attribution: Option<String>,
    /// What was changed compared with the original data
    #[arg(long, value_name = "TEXT")]
    changes: Option<String>,
}

#[derive(Debug, Args)]
#[command(next_help_heading = "Columns, for csv and parquet")]
struct ColumnArgs {
    /// Column with the time [default: time]
    #[arg(long, value_name = "NAME")]
    time_column: Option<String>,
    /// Unit of the time since 1970 UTC. Without it, judged from the size of each value
    #[arg(long, value_enum, value_name = "UNIT")]
    time_unit: Option<UnitArg>,
    /// Column with the price [default: price]
    #[arg(long, value_name = "NAME")]
    price_column: Option<String>,
    /// Column with the quantity in the base asset [default: qty]
    #[arg(long, value_name = "NAME")]
    qty_column: Option<String>,
    /// Column with the side of the aggressor. Without it, every side is unknown
    #[arg(long, value_name = "NAME")]
    side_column: Option<String>,
    /// Column with a trade id that always increases
    #[arg(long, value_name = "NAME")]
    id_column: Option<String>,
    /// Words that mean the buyer was the aggressor [default: buy,b]
    #[arg(
        long,
        value_name = "WORDS",
        value_delimiter = ',',
        requires = "side_column"
    )]
    buy_words: Option<Vec<String>>,
    /// Words that mean the seller was the aggressor [default: sell,s]
    #[arg(
        long,
        value_name = "WORDS",
        value_delimiter = ',',
        requires = "side_column"
    )]
    sell_words: Option<Vec<String>>,
    /// Words that mean the side is not known [default: an empty cell and "unknown"]
    #[arg(
        long,
        value_name = "WORDS",
        value_delimiter = ',',
        requires = "side_column"
    )]
    unknown_words: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum UnitArg {
    S,
    Ms,
    Us,
    Ns,
}

impl From<UnitArg> for TimeUnit {
    fn from(unit: UnitArg) -> Self {
        match unit {
            UnitArg::S => Self::Seconds,
            UnitArg::Ms => Self::Millis,
            UnitArg::Us => Self::Micros,
            UnitArg::Ns => Self::Nanos,
        }
    }
}

impl From<ColumnArgs> for ColumnMap {
    fn from(args: ColumnArgs) -> Self {
        let columns = Self::default();
        let words = SideWords::default();
        Self {
            time: args.time_column.unwrap_or(columns.time),
            price: args.price_column.unwrap_or(columns.price),
            qty: args.qty_column.unwrap_or(columns.qty),
            side: args.side_column,
            id: args.id_column,
            time_unit: args.time_unit.map_or(columns.time_unit, TimeUnit::from),
            side_words: SideWords {
                buy: args.buy_words.unwrap_or(words.buy),
                sell: args.sell_words.unwrap_or(words.sell),
                unknown: args.unknown_words.unwrap_or(words.unknown),
            },
        }
    }
}

pub fn run(args: PackArgs) -> Result<()> {
    let output = args.output.clone();
    let (source, options) = prepare(args)?;
    if let Some(terms) = source.terms() {
        eprintln!("Data terms: {terms}");
    } else if options.source.licence.is_none() {
        eprintln!("No licence given. Check what you may do with the data before sharing it.");
    }
    for folder in unfinished_runs(&output)? {
        eprintln!(
            "Found {}, which another run left behind or is still using. It stays as it is.",
            folder.display()
        );
    }
    let mut progress = ProgressLines::new();
    let report = tapetiles_pack::pack(source.as_ref(), &options, &output, &mut |step| {
        progress.show(step);
    })?;
    for warning in warnings(&report) {
        eprintln!("Warning: {warning}");
    }
    crate::print(&summary(&report, &output))?;
    Ok(())
}

fn prepare(args: PackArgs) -> Result<(Box<dyn TradeSource>, PackOptions)> {
    ensure!(
        args.source == SourceKind::Parquet || !args.allow_floats,
        "--allow-floats only applies to --source parquet"
    );
    ensure!(
        args.source != SourceKind::BinanceSpot || args.columns.is_none(),
        "--source binance-spot has fixed columns, so column options do not apply"
    );
    let columns = args.columns.map(ColumnMap::from).unwrap_or_default();
    let source: Box<dyn TradeSource> = match args.source {
        SourceKind::Csv => Box::new(CsvSource::new(args.files, columns)),
        SourceKind::Parquet => {
            Box::new(ParquetSource::new(args.files, columns).allow_floats(args.allow_floats))
        }
        SourceKind::BinanceSpot => Box::new(BinanceSpotSource::new(args.files)),
    };
    let options = PackOptions {
        symbol: args.symbol,
        base: args.details.base,
        quote: args.details.quote,
        price_decimals: args.price_decimals,
        qty_decimals: args.qty_decimals,
        bin_size: args.bin_size,
        shorten_times: args.shorten_times,
        gaps: args
            .gaps
            .as_deref()
            .map(read_gaps)
            .transpose()?
            .unwrap_or_default(),
        source: SourceDetails {
            name: args.details.source_name,
            synthetic: args.details.synthetic,
            url: args.details.url,
            licence: args.details.licence,
            attribution: args.details.attribution,
            changes: args.details.changes,
        },
    };
    Ok((source, options))
}

/// Prints a line now and then, however often it is told about progress.
struct ProgressLines {
    last: Instant,
}

impl ProgressLines {
    const PAUSE: Duration = Duration::from_secs(5);

    fn new() -> Self {
        Self {
            last: Instant::now(),
        }
    }

    fn show(&mut self, progress: Progress) {
        if self.last.elapsed() < Self::PAUSE {
            return;
        }
        self.last = Instant::now();
        let step = match progress.pass {
            Pass::Decimals => "Finding decimals",
            Pass::Write => "Writing",
        };
        eprintln!("{step}: {} trades", grouped(progress.trades));
    }
}

fn warnings(report: &Report) -> Vec<String> {
    let mut warnings = Vec::new();
    if report.id_jumps > 0 {
        warnings.push(format!(
            "trade ids are not continuous (jumps: {}, ids skipped: {}). Trades may be missing from the input.",
            grouped(report.id_jumps),
            grouped(report.ids_skipped)
        ));
    }
    if report.unknown_sides == report.manifest.trades.rows {
        warnings.push(
            "no trade has a known side, so buy and sell volume are empty. \
             If the input has a side column, name it with --side-column."
                .to_owned(),
        );
    } else if report.unknown_sides > 0 {
        warnings.push(format!(
            "trades without a known side: {}.",
            grouped(report.unknown_sides)
        ));
    }
    if report.shortened_times > 0 {
        warnings.push(format!(
            "times cut to a whole microsecond, the finest a dataset stores: {}.",
            grouped(report.shortened_times)
        ));
    }
    warnings
}

fn summary(report: &Report, output: &Path) -> String {
    let manifest = &report.manifest;
    let mut lines = vec![
        format!(
            "Packed {} trades of {} into {}",
            grouped(manifest.trades.rows),
            manifest.symbol,
            output.display()
        ),
        format!(
            "  time      {} to {}",
            format_utc(manifest.first),
            format_utc(manifest.last)
        ),
        format!(
            "  decimals  price {}, quantity {}",
            manifest.price_decimals, manifest.qty_decimals
        ),
    ];
    let levels: Vec<String> = manifest
        .levels
        .iter()
        .map(|level| format!("{} {}", level.name, grouped(level.rows)))
        .collect();
    lines.push(format!("  bars      {}", levels.join(", ")));
    if !report.dropped_levels.is_empty() {
        let names: Vec<String> = report
            .dropped_levels
            .iter()
            .map(Timeframe::to_string)
            .collect();
        lines.push(format!(
            "            left out {}: reading the trades is about as fast",
            names.join(" and ")
        ));
    }
    if let Some(bins) = &manifest.bins {
        let size = decimal::format(bins.bin_size.into(), manifest.price_decimals.into());
        lines.push(format!(
            "  bins      {}, each {size} wide",
            grouped(bins.rows)
        ));
    }
    let extra = manifest.levels.iter().flat_map(|level| &level.files);
    let extra = extra.chain(manifest.bins.iter().flat_map(|bins| &bins.files));
    lines.push(format!(
        "  size      trades {} KB, bars and bins {} KB",
        kilobytes(&manifest.trades.files),
        kilobytes(extra)
    ));
    lines.join("\n") + "\n"
}

fn kilobytes<'a>(files: impl IntoIterator<Item = &'a DataFile>) -> String {
    let bytes: u64 = files.into_iter().map(|file| file.bytes).sum();
    grouped(bytes.div_ceil(1_000))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use clap::Parser;

    use super::*;

    #[derive(Debug, Parser)]
    struct Command {
        #[command(flatten)]
        pack: PackArgs,
    }

    fn parse(extra: &[&str]) -> Result<PackArgs, clap::Error> {
        let fixed = ["pack", "trades.csv", "--symbol", "BTC-USD", "-o", "btc"];
        Command::try_parse_from(fixed.iter().chain(extra)).map(|command| command.pack)
    }

    fn error_of(extra: &[&str]) -> String {
        match parse(extra) {
            Ok(args) => prepare(args).err().expect("should be refused").to_string(),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn the_command_definition_is_consistent() {
        use clap::CommandFactory;
        Command::command().debug_assert();
    }

    #[test]
    fn column_options_reach_the_source() {
        let args = parse(&[
            "--source=csv",
            "--time-column=ts",
            "--time-unit=ms",
            "--side-column=taker",
            "--buy-words=ask,1",
            "--unknown-words=",
        ])
        .unwrap();
        let columns = ColumnMap::from(args.columns.unwrap());
        assert_eq!(
            (columns.time.as_str(), columns.price.as_str()),
            ("ts", "price")
        );
        assert_eq!(columns.time_unit, TimeUnit::Millis);
        assert_eq!(columns.side.as_deref(), Some("taker"));
        assert_eq!(columns.side_words.buy, ["ask", "1"]);
        assert_eq!(columns.side_words.sell, SideWords::default().sell);
        assert_eq!(columns.side_words.unknown, [""]);
    }

    #[test]
    fn options_that_would_be_ignored_are_refused() {
        assert!(error_of(&["--source=binance-spot", "--price-column=p"]).contains("fixed columns"));
        assert!(error_of(&["--source=csv", "--allow-floats"]).contains("--source parquet"));
        assert!(error_of(&["--source=csv", "--buy-words=ask"]).contains("--side-column"));
        assert!(error_of(&[]).contains("--source"));
        assert!(prepare(parse(&["--source=binance-spot"]).unwrap()).is_ok());
        assert!(prepare(parse(&["--source=parquet", "--allow-floats"]).unwrap()).is_ok());
    }

    #[test]
    fn times_are_only_shortened_on_request() {
        let shortens = |extra: &[&str]| prepare(parse(extra).unwrap()).unwrap().1.shorten_times;
        assert!(!shortens(&["--source=csv"]));
        assert!(shortens(&["--source=csv", "--shorten-times"]));
    }

    #[test]
    fn packs_and_describes_a_small_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name).to_string_lossy().into_owned();
        fs::write(
            path("t.csv"),
            "time,price,qty,id\n1704067200,1.5,2,1\n1704067260,2,3,5\n",
        )
        .unwrap();
        fs::write(
            path("gaps.json"),
            r#"[{ "from": 0, "to": 9, "kind": "halt" }]"#,
        )
        .unwrap();
        let (file, gaps, output) = (path("t.csv"), path("gaps.json"), path("out"));
        let args = Command::try_parse_from([
            "pack",
            &file,
            "--source=csv",
            "--symbol=T-USD",
            "--id-column=id",
            "--bin-size=0.5",
            "--licence=CC0-1.0",
            "--gaps",
            &gaps,
            "-o",
            &output,
        ])
        .unwrap()
        .pack;
        let (source, options) = prepare(args).unwrap();
        let report =
            tapetiles_pack::pack(source.as_ref(), &options, Path::new(&output), &mut |_| {})
                .unwrap();
        assert_eq!(report.manifest.source.licence.as_deref(), Some("CC0-1.0"));
        assert_eq!(report.manifest.gaps.len(), 1);
        let checked = tapetiles_read::verify(&tapetiles_read::Dataset::open(&output).unwrap());
        assert!(
            checked.problems.is_empty() && checked.compared,
            "{checked:?}"
        );

        let text = summary(&report, Path::new("out"));
        for part in [
            "Packed 2 trades of T-USD into out",
            "2024-01-01T00:00:00Z to 2024-01-01T00:01:00Z",
            "price 1, quantity 0",
            "bars      1m 2, 5m 1",
            "left out 1s and 10s",
            "2, each 0.5 wide",
        ] {
            assert!(text.contains(part), "{part:?} is missing from\n{text}");
        }
        let warnings = warnings(&report);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings[0].contains("jumps: 1, ids skipped: 3"));
        assert!(warnings[1].contains("--side-column"));
    }
}
