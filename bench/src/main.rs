//! Packs a synthetic market of any size, without an input file.

mod market;

use std::path::PathBuf;
use std::time::Instant;

use anyhow::Result;
use clap::Parser;
use tapetiles_pack::{PackOptions, SourceDetails, pack};

use crate::market::{Market, PRICE_DECIMALS, QTY_DECIMALS};

/// Write a synthetic dataset for speed tests
#[derive(Debug, Parser)]
struct Args {
    /// Folder to create
    #[arg(short, long)]
    out: PathBuf,
    /// Number of trades
    #[arg(long, default_value_t = 20_000_000)]
    trades: u64,
    /// Length of the history, roughly
    #[arg(long, default_value_t = 730)]
    days: u32,
    #[arg(long, default_value_t = 1)]
    seed: u64,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let market = Market {
        trades: args.trades,
        days: args.days,
        seed: args.seed,
    };
    let options = PackOptions {
        symbol: "SYNTH-USD".into(),
        base: Some("SYNTH".into()),
        quote: Some("USD".into()),
        price_decimals: Some(PRICE_DECIMALS),
        qty_decimals: Some(QTY_DECIMALS),
        bin_size: Some("10".into()),
        source: SourceDetails {
            synthetic: true,
            licence: Some("CC0-1.0".into()),
            ..SourceDetails::default()
        },
        ..PackOptions::default()
    };
    let started = Instant::now();
    pack(&market, &options, &args.out, &mut |_| {})?;
    let seconds = started.elapsed().as_secs_f64();
    println!(
        "{} trades in {seconds:.1} s, {:.0} per second",
        args.trades,
        args.trades as f64 / seconds
    );
    Ok(())
}
